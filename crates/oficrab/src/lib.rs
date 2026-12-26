//! Oficrab converts documents without an office suite.
//!
//! ```no_run
//! use oficrab::{ConvertOptions, Engine, Format};
//!
//! let engine = Engine::builder().build();
//! let options = ConvertOptions::new(Format::Pdf);
//! let report = engine.convert_file("report.docx", "report.pdf", &options)?;
//! for problem in &report.diagnostics {
//!     eprintln!("{}: {}", problem.code, problem.message);
//! }
//! # Ok::<(), oficrab::Error>(())
//! ```
//!
//! [`Format::conversions`] lists what the engine can do. Every difference
//! from the source that the engine knows of is in [`Report::diagnostics`].
//!
//! The module [`document`] describes new documents in code, such as invoices and
//! reports, and [`Engine::write_document`] makes PDF files of them.

mod engine;
mod format;

pub use engine::{ConvertOptions, Engine, EngineBuilder, Inspection, Report, write_atomically};
pub use format::{Conversion, Fidelity, Format};
pub use oficrab_core::calendar::Moment;
pub use oficrab_core::{
    Diagnostic, DiagnosticKind, Diagnostics, Error, Limits, Result, Twips, scan, sheet, word,
};
pub use oficrab_embed::Embedder;
pub use oficrab_layout as layout;
pub use oficrab_pdf::document;
pub use oficrab_search as search;
