//! Makes invoices from one template, one for each customer, and a page from HTML without a
//! template.
//!
//!     cargo run -p foliarch --features templates --example invoices -- /tmp/invoices

use std::path::PathBuf;

use foliarch::Engine;
use foliarch::html::{Html, page};
use foliarch::template::{Model, Sources, Templates};
use serde::Serialize;

/// The data of `docs/templates/invoice.html`. A template can use every member by its name.
#[derive(Serialize)]
struct Data {
    title: String,
    company: Company,
    customer: Customer,
    invoice: Invoice,
}

#[derive(Serialize)]
struct Company {
    name: &'static str,
    address: &'static str,
    iban: &'static str,
}

#[derive(Serialize)]
struct Customer {
    name: &'static str,
    address: &'static str,
}

#[derive(Serialize)]
struct Invoice {
    number: String,
    issued: Date,
    due: Date,
    payment_url: String,
    lines: Vec<Line>,
    subtotal: f64,
    tax: f64,
    total: f64,
}

#[derive(Serialize)]
struct Line {
    name: &'static str,
    note: Option<&'static str>,
    quantity: u32,
    price: f64,
}

/// A date that a template can write in any form. Text would stay text.
#[derive(Serialize)]
struct Date {
    #[serde(rename = "$date")]
    day: &'static str,
}

fn invoice(number: usize, customer: Customer, lines: Vec<Line>) -> Data {
    let cents = |own: f64| (own * 100.0).round() / 100.0;
    let subtotal = cents(
        lines
            .iter()
            .map(|own| f64::from(own.quantity) * own.price)
            .sum(),
    );
    let tax = cents(subtotal * 0.21);
    let number = format!("2026-{number:04}");
    Data {
        title: format!("Invoice {number}"),
        company: Company {
            name: "Northwind Studio",
            address: "12 Harbour Street, Valencia",
            iban: "ES91 2100 0418 4502 0005 1332",
        },
        customer,
        invoice: Invoice {
            payment_url: format!("https://pay.example.com/{number}"),
            number,
            issued: Date { day: "2026-12-26" },
            due: Date { day: "2027-01-25" },
            lines,
            subtotal,
            tax,
            total: cents(subtotal + tax),
        },
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "invoices".into()));
    std::fs::create_dir_all(&folder)?;
    let customers = [
        ("Lumen Robotics S.L.", "Avenida del Mar 88, Valencia", 36),
        ("Café Central <Bilbao>", "Gran Vía 14, Bilbao", 4),
        ("Ana Ruiz & Daughters", "Calle Mayor 3, Toledo", 12),
    ];

    // The engine lists the fonts once, and the template is compiled once.
    let engine = Engine::builder().build();
    let templates = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/templates");
    let template = Templates::new()
        .sources(Sources::new().folder(templates))
        .load("invoice.html")?;

    // Both can serve many threads.
    std::thread::scope(|scope| {
        let work = customers.into_iter().enumerate();
        let threads: Vec<_> = work
            .map(|(index, (name, address, hours))| {
                let (engine, template, folder) = (&engine, &template, &folder);
                scope.spawn(move || -> foliarch::Result<()> {
                    let lines = vec![
                        Line {
                            name: "Product design",
                            note: Some("Hours of work"),
                            quantity: hours,
                            price: 85.0,
                        },
                        Line {
                            name: "Icon set",
                            note: None,
                            quantity: 1,
                            price: 640.5,
                        },
                    ];
                    let data = invoice(142 + index, Customer { name, address }, lines);
                    let pdf = engine.write_html(&template.html(&Model::new(&data)?)?)?;
                    for problem in &pdf.diagnostics {
                        eprintln!("{}: {}", problem.code, problem.message);
                    }
                    let path = folder.join(format!("{}.pdf", data.invoice.number));
                    std::fs::write(&path, pdf.bytes)?;
                    println!("{}, {} page(s)", path.display(), pdf.pages);
                    Ok(())
                })
            })
            .collect();
        threads
            .into_iter()
            .try_for_each(|thread| thread.join().expect("no thread panics"))
    })?;

    // HTML from elsewhere needs no template.
    let label = Html::new(
        "<style>
           body { margin: 0; font: 11pt sans-serif; display: flex; gap: 5mm; align-items: center }
           folio-qr { width: 24mm; height: 24mm }
         </style>
         <folio-qr value='https://example.com/parcels/7781'></folio-qr>
         <div><b>Lumen Robotics S.L.</b><br>Avenida del Mar 88<br>46011 Valencia</div>",
    )
    .page(page("100mm 50mm").ok_or("no such size")?);
    std::fs::write(folder.join("label.pdf"), engine.write_html(&label)?.bytes)?;
    Ok(())
}
