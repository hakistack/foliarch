//! Documents of five kinds: a report with a table of contents, a long statement, a catalogue, a
//! letter, and charts and codes: `cargo run -p foliarch-pdf --example gallery -- folder`

use std::path::PathBuf;
use std::sync::Arc;

use foliarch_pdf::document::{
    Cell, Chart, Code, Column, Contents, Document, Element, FontLibrary, Image, Layer, Limits,
    Line, List, Page, Panel, Rgb, Row, Side, Span, Style, Table, Text,
};

const GREEN: Rgb = Rgb(20, 98, 84);
const PALE: Rgb = Rgb(236, 244, 242);
const GREY: Rgb = Rgb(110, 118, 130);
const RULE: Rgb = Rgb(214, 220, 224);

const TEXT: &str = "Las ventas crecieron en todas las regiones, con más fuerza en el sur, \
    donde abrieron dos tiendas. Los costos subieron menos que las ventas, así que el margen \
    mejoró por tercer trimestre seguido.";

fn pages() -> Text {
    let small = |span: Span| span.size(8.5).color(GREY);
    Text::new(small(Span::new("Página ")))
        .span(small(Span::page_number()))
        .span(small(Span::new(" de ")))
        .span(small(Span::page_count()))
}

fn card(name: &str, value: &str, note: &str) -> Panel {
    Panel::new()
        .background(PALE)
        .border(0.5, RULE)
        .round(6.0)
        .padding(8.0, 10.0)
        .gap(2.0)
        .with(Text::new(name).size(8.5).color(GREY))
        .with(Text::new(value).size(18.0).bold().color(GREEN))
        .with(Text::new(note).size(8.5))
}

fn report() -> Document {
    let mut out = Document::new()
        .title("Informe anual 2026")
        .language("es")
        .page(Page::a4())
        .style(Style::new().font("Carlito").size(11.0))
        .heading_style(1, Style::new().color(GREEN))
        .header(
            Panel::new()
                .gap(3.0)
                .with(
                    Row::new()
                        .fill(Text::new("Informe anual 2026").size(8.5).color(GREY))
                        .fill(
                            Text::new("Empresa de ejemplo")
                                .size(8.5)
                                .color(GREY)
                                .right(),
                        ),
                )
                .with(Line::new(0.5, RULE)),
        )
        .footer(pages().center())
        .with(Element::Space(120.0))
        .with(
            Text::new("Informe anual 2026")
                .size(32.0)
                .bold()
                .color(GREEN),
        )
        .with(
            Text::new("Resultados, regiones y plan para 2027")
                .size(14.0)
                .color(GREY),
        )
        .with(Element::PageBreak)
        .with(Text::new("Índice").size(20.0).bold().color(GREEN))
        .with(Contents::new());
    let chapters = [
        "Resumen",
        "Resultados por región",
        "Clientes",
        "Plan para 2027",
    ];
    for (i, chapter) in chapters.into_iter().enumerate() {
        out = out
            .with(Element::PageBreak)
            .with(Text::new(chapter).heading(1));
        if i == 0 {
            out = out.with(
                Row::new()
                    .fill(card("Ventas", "$4.2 M", "12% más que en 2025"))
                    .fill(card("Clientes", "1,284", "96 nuevos"))
                    .fill(card(
                        "Margen",
                        "31%",
                        "2 puntos más, el mejor resultado de los últimos cinco años",
                    )),
            );
        }
        for part in ["Situación", "Causas", "Qué sigue"] {
            let list = List::numbers()
                .item("Revisar los precios de cada región.")
                .item(
                    Panel::new()
                        .gap(3.0)
                        .with("Formar a los equipos nuevos:")
                        .with(List::bullets().items(["ventas,", "atención al cliente."])),
                )
                .item(
                    Text::new("Medir de nuevo ")
                        .span(Span::new("en marzo").bold())
                        .span("."),
                );
            out = out
                .with(Text::new(part).heading(2))
                .with(Text::new(TEXT).justify())
                .with(
                    Row::new()
                        .gap(18.0)
                        .share(2.0, Panel::new().with(Text::new(TEXT).justify()).with(list))
                        .share(
                            1.0,
                            Table::new([Column::fill(), Column::fixed(48.0).right()])
                                .header(["Región", "Ventas"])
                                .rows([["Norte", "1.1 M"], ["Sur", "1.9 M"], ["Oeste", "1.2 M"]])
                                .lines(0.5, RULE),
                        ),
                )
                .with(Text::new(TEXT).justify());
        }
    }
    out
}

fn statement() -> Document {
    let mut balance = 1_250_000_i64;
    let mut table = Table::new([
        Column::fixed(58.0),
        Column::fill(),
        Column::fixed(70.0).right(),
        Column::fixed(78.0).right(),
    ])
    .header([
        Cell::new("Fecha").rows(2),
        Cell::new("Descripción").rows(2),
        Cell::new(Text::new("Dólares").center()).columns(2),
    ])
    .header(["Movimiento", "Saldo"])
    .header_background(PALE)
    .grid(0.5, RULE)
    .padding(2.0, 5.0);
    for i in 0..4200_i64 {
        let change = (i * 7919) % 50_000 - 24_000;
        balance += change;
        let money = |cents: i64| {
            format!(
                "{}{}.{:02}",
                if cents < 0 { "-" } else { "" },
                cents.abs() / 100,
                cents.abs() % 100
            )
        };
        table = table.row([
            format!("2026-{:02}-{:02}", i / 350 + 1, i % 28 + 1),
            format!("Operación {}", i + 1),
            money(change),
            money(balance),
        ]);
    }
    Document::new()
        .title("Estado de cuenta")
        .language("es")
        .style(Style::new().font("Liberation Sans").size(9.0))
        .header(Text::new("Estado de cuenta 000-123").bold())
        .footer(pages().right())
        .with(table)
}

/// A picture of its own for each product.
fn picture(seed: u32) -> Result<Arc<[u8]>, png::EncodingError> {
    let (width, height) = (240, 160);
    let mut pixels = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let ring = (x as i32 - 120).pow(2) + (y as i32 - 80).pow(2);
            let inside = ring < 60 * 60 && ring > (seed as i32 * 5 % 50).pow(2);
            let base = [seed * 53 % 160, seed * 97 % 160, seed * 29 % 160];
            pixels.extend(base.map(|c| (c + if inside { 90 } else { x * 40 / width }) as u8));
        }
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&pixels)?;
    writer.finish()?;
    Ok(out.into())
}

fn catalogue() -> Result<Document, png::EncodingError> {
    let mut out = Document::new()
        .title("Catálogo")
        .language("es")
        .page(Page::letter().landscape().margins(45.0, 45.0))
        .style(Style::new().font("Carlito"))
        .footer(pages().center())
        .gap(14.0)
        .with(Text::new("Catálogo de primavera").heading(1));
    for line in 0..6 {
        let mut row = Row::new().gap(14.0).keep_together();
        for column in 0..4 {
            let number = line * 4 + column + 1;
            row = row.fill(
                Panel::new()
                    .border(0.5, RULE)
                    .round(8.0)
                    .padding(8.0, 8.0)
                    .gap(4.0)
                    .with(
                        Image::new(picture(number)?)
                            .width(400.0)
                            .description(format!("Foto del producto {number}")),
                    )
                    .with(Text::new(format!("Producto {number}")).bold())
                    .with(
                        Text::new("Hecho a mano, en tres tamaños.")
                            .size(9.0)
                            .color(GREY),
                    )
                    .with(
                        Text::new(format!("${}.00", number * 7 + 5))
                            .bold()
                            .color(GREEN)
                            .right(),
                    ),
            );
        }
        out = out.with(row);
    }
    Ok(out)
}

fn letter() -> Document {
    Document::new()
        .title("Carta")
        .language("es")
        .page(Page::letter().margins(72.0, 80.0))
        .style(Style::new().font("Liberation Serif").size(12.0))
        .gap(12.0)
        .with(Text::new("San Juan, 26 de diciembre de 2026").right())
        .with(Element::Space(24.0))
        .with("Sra. Ana Ejemplo\nDirectora de compras\nAvenida Prueba 200\nPonce, PR")
        .with(Text::new("Estimada señora Ejemplo:"))
        .with(Text::new(TEXT).justify().line_height(1.15))
        .with(
            Text::new([TEXT, TEXT].join(" "))
                .justify()
                .line_height(1.15),
        )
        .with("Atentamente,")
        .with(Element::Space(40.0))
        .with(
            Panel::new().keep_together().gap(2.0).with(
                Row::new().fixed(
                    200.0,
                    Panel::new()
                        .gap(4.0)
                        .with(Line::new(0.75, Rgb(0, 0, 0)))
                        .with(Text::new("Luis Prueba\nGerente")),
                ),
            ),
        )
}

fn figures() -> Document {
    let months = ["Ene", "Feb", "Mar", "Abr", "May", "Jun"];
    let regions = ["Norte", "Sur", "Oeste", "Metro"];
    let boxed = |chart: Chart| {
        let panel = Panel::new().border(0.5, RULE).round(6.0).padding(6.0, 6.0);
        panel.with(chart.height(165.0))
    };
    let two_years = |chart: Chart| {
        chart
            .series("2025", [310.0, 285.0, 342.0, 361.0, 330.0, 398.0])
            .series("2026", [352.0, 340.0, 371.0, 420.0, 405.0, 467.0])
    };
    let sales = two_years(Chart::columns(months).title("Ventas por mes"))
        .value_title("Miles de dólares")
        .format("$#,##0")
        .description("Columnas: cada mes de 2026 vendió más que el mismo mes de 2025.");
    let bars = Chart::bars(regions)
        .title("Pedidos por región")
        .series("Pedidos", [1240.0, 1985.0, 870.0, 1530.0])
        .colors([GREEN])
        .labels()
        .description("Barras: la segunda región tiene más pedidos, 1985, y la tercera menos, 870.");
    let lines = two_years(Chart::lines(months).title("Tendencia"))
        .description("Líneas: las ventas de 2025 y 2026 suben de enero a junio.");
    let areas = Chart::areas(months)
        .title("Costos acumulados")
        .stacked()
        .series("Personal", [120.0, 122.0, 125.0, 131.0, 130.0, 134.0])
        .series("Materiales", [80.0, 72.0, 90.0, 95.0, 84.0, 102.0])
        .series("Envíos", [31.0, 28.0, 36.0, 40.0, 37.0, 45.0])
        .description("Áreas: el personal es el mayor de los tres costos en todos los meses.");
    let pie = Chart::pie(regions)
        .title("Parte de cada región")
        .series("Ventas", [1.1, 1.9, 0.8, 1.4])
        .legend(Side::Right)
        .labels()
        .description("Círculo: la segunda región tiene la parte más grande.");
    let ring = Chart::doughnut(["Pagadas", "Pendientes", "Vencidas"])
        .title("Facturas")
        .series("Facturas", [182.0, 41.0, 12.0])
        .labels()
        .description("Anillo: 182 facturas pagadas, 41 pendientes y 12 vencidas.");
    let codes = [
        ("QR", Code::qr("https://example.com/facturas/2026-0042")),
        ("Code 128", Code::code_128("PKG-2026-004213")),
        ("EAN-13", Code::ean_13("401234512345")),
        ("UPC-A", Code::upc_a("03600029145")),
        ("EAN-8", Code::ean_8("9638507")),
    ];
    let codes = Table::new([Column::fixed(70.0), Column::fill()])
        .rows(codes.map(|(name, code)| [Cell::new(Text::new(name).bold()), code.into()]));
    let sample = Text::new("MUESTRA")
        .size(120.0)
        .bold()
        .color(Rgb(238, 240, 242))
        .center();
    Document::new()
        .title("Gráficos y códigos")
        .language("es")
        .style(Style::new().font("Carlito"))
        .footer(pages().center())
        .behind(Layer::new(Panel::new().middle().with(sample)).turn(-52.0))
        .with(Text::new("Gráficos y códigos").heading(1))
        .with(Row::new().fill(boxed(sales)).fill(boxed(bars)))
        .with(Row::new().fill(boxed(lines)).fill(boxed(areas)))
        .with(Row::new().fill(boxed(pie)).fill(boxed(ring)))
        .with(codes)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = PathBuf::from(std::env::args().nth(1).unwrap_or(".".into()));
    std::fs::create_dir_all(&folder)?;
    let fonts = FontLibrary::new(true, &[""; 0])?;
    let documents = [
        ("report", report()),
        ("statement", statement()),
        ("catalogue", catalogue()?),
        ("letter", letter()),
        ("figures", figures()),
    ];
    for (name, document) in documents {
        let pdf = document.pdf(&fonts, &Limits::default())?;
        std::fs::write(folder.join(name).with_extension("pdf"), &pdf.bytes)?;
        for problem in &pdf.diagnostics {
            eprintln!("{name}: {}: {}", problem.code, problem.message);
        }
    }
    Ok(())
}
