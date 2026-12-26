//! Documents of four kinds: a report with a table of contents, a long statement, a catalogue and a
//! letter: `cargo run -p oficrab-pdf --example gallery -- folder`

use std::path::PathBuf;
use std::sync::Arc;

use oficrab_pdf::document::{
    Cell, Column, Contents, Document, Element, FontLibrary, Image, Limits, Line, List, Page, Panel,
    Rgb, Row, Span, Style, Table, Text,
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
                    .padding(8.0, 8.0)
                    .gap(4.0)
                    .with(Image::new(picture(number)?).width(400.0))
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = PathBuf::from(std::env::args().nth(1).unwrap_or(".".into()));
    std::fs::create_dir_all(&folder)?;
    let fonts = FontLibrary::new(true, &[""; 0])?;
    let documents = [
        ("report", report()),
        ("statement", statement()),
        ("catalogue", catalogue()?),
        ("letter", letter()),
    ];
    for (name, document) in documents {
        let (pdf, diagnostics) = document.pdf(&fonts, &Limits::default())?;
        std::fs::write(folder.join(name).with_extension("pdf"), pdf)?;
        for problem in &diagnostics {
            eprintln!("{name}: {}: {}", problem.code, problem.message);
        }
    }
    Ok(())
}
