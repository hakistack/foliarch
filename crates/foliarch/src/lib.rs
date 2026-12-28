//! Foliarch converts documents without an office suite.
//!
//! ```no_run
//! use foliarch::{ConvertOptions, Engine, Format};
//!
//! let engine = Engine::builder().build();
//! let options = ConvertOptions::new(Format::Pdf);
//! let report = engine.convert_file("report.docx", "report.pdf", &options)?;
//! for problem in &report.diagnostics {
//!     eprintln!("{}: {}", problem.code, problem.message);
//! }
//! # Ok::<(), foliarch::Error>(())
//! ```
//!
//! [`Format::conversions`] lists what the engine can do. Every difference
//! from the source that the engine knows of is in [`Report::diagnostics`].
//!
//! The module [`document`] describes new documents in code, such as invoices and
//! reports, and [`Engine::write_document`] makes PDF files of them.
//!
//! With the feature `html`, the module [`html`] lays out HTML with CSS, and
//! [`Engine::write_html`] makes PDF files of it. With the feature `templates`, the module
//! [`template`] fills HTML templates and Word documents with data:
//!
//! ```no_run
//! # #[cfg(feature = "templates")]
//! # fn main() -> foliarch::Result<()> {
//! use foliarch::template::{Model, Sources, Templates};
//!
//! let engine = foliarch::Engine::builder().build();
//! let templates = Templates::new().sources(Sources::new().folder("templates"));
//! let invoice = templates.load("invoice.html")?;
//! let data = Model::from_json(r#"{"number": 42, "lines": []}"#)?;
//! let pdf = engine.write_html(&invoice.html(&data)?)?;
//! std::fs::write("invoice.pdf", pdf.bytes)?;
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "templates"))]
//! # fn main() {}
//! ```

mod engine;
mod format;

pub use engine::{ConvertOptions, Engine, EngineBuilder, Inspection, Report, write_atomically};
pub use foliarch_core::calendar::Moment;
pub use foliarch_core::{
    Diagnostic, DiagnosticKind, Diagnostics, Error, Limits, Result, TemplateProblem, Twips, scan,
    sheet, word,
};
pub use foliarch_embed::Embedder;
#[cfg(feature = "html")]
pub use foliarch_html as html;
pub use foliarch_layout as layout;
pub use foliarch_pdf::{Archive, ParseStandardsError, Standards, document};
pub use foliarch_search as search;
#[cfg(feature = "templates")]
pub use foliarch_template as template;
pub use format::{Conversion, Fidelity, Format};
