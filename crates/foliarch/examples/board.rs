//! A report with cells of a workbook and a slide of a presentation, from the files
//! in `docs/samples`: `cargo run -p foliarch --example board -- board.pdf`

use std::path::Path;

use foliarch::document::{Document, Page, Panel, Rgb, Sheet, Slide, Span, Style, Text};
use foliarch::{ConvertOptions, Engine, Format};

const GREEN: Rgb = Rgb(15, 118, 110);
const RULE: Rgb = Rgb(200, 208, 216);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/samples");
    let engine = Engine::builder().build();
    let options = ConvertOptions::new(Format::Pdf);
    let (budget, _) =
        engine.read_workbook(&std::fs::read(samples.join("budget.xlsx"))?, &options)?;
    let (review, _) =
        engine.read_presentation(&std::fs::read(samples.join("review.pptx"))?, &options)?;

    let report = Document::new()
        .title("Report to the board")
        .language("en")
        .page(Page::a4())
        .style(Style::new().font("Carlito").size(11.0))
        .heading_style(1, Style::new().color(GREEN))
        .heading_style(2, Style::new().color(GREEN))
        .footer(
            Text::new("Page ")
                .span(Span::page_number())
                .span(" of ")
                .span(Span::page_count())
                .center(),
        )
        .with(Text::new("Report to the board").heading(1))
        .with("These are the cells of the budget, with the formats that they have in Excel.")
        .with(Text::new("Income and costs").heading(2))
        .with(Sheet::new(budget).range("A4:E17"))
        .with(Text::new("From the presentation").heading(2))
        .with(
            Panel::new()
                .border(0.75, RULE)
                .width(330.0)
                .center()
                .with(Slide::new(review, 1)),
        );
    let pdf = engine.write_document(&report)?;
    for found in &pdf.diagnostics {
        eprintln!("{}: {}", found.code, found.message);
    }
    let path = std::env::args().nth(1).unwrap_or("board.pdf".to_owned());
    std::fs::write(path, pdf.bytes)?;
    Ok(())
}
